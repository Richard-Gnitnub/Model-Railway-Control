#![forbid(unsafe_code)]

use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    net::SocketAddr,
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

use model_railway_control::benchmark_workload;
use model_railway_control::dcc_ex::{
    Adapter, BlockSensor, Command, FeedbackConfig, FeedbackSnapshot, PointSensors, StationEvent,
};
use model_railway_control::handover::{
    HandoverReport, HandoverScenario, replay_handover, simulate_handover,
};
use model_railway_control::maryport_live::{OperatingSessionReport, replay_operating_session};
use model_railway_control::natural_language::{
    NaturalLanguageReport, NaturalLanguageScenario, replay_natural_language,
    simulate_natural_language,
};
use model_railway_control::shunting::{
    ShuntingReport, ShuntingScenario, replay_shunting, simulate_shunting,
};
use model_railway_control::timetable::{
    TimetableReport, TimetableScenario, benchmark_timetable, replay_timetable, simulate_timetable,
};
use model_railway_control::withrottle::serve_withrottle;
use model_railway_control::{
    LoopReport, LoopScenario, PassingLoopReport, PassingLoopScenario, Report, Scenario, replay,
    replay_loop, replay_passing_loop, simulate, simulate_loop, simulate_passing_loop,
};
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};

#[cfg(test)]
#[path = "../tests/support/audit.rs"]
mod audit_test;
mod live_cli;
mod maryport_checkpoint;
mod maryport_http;

use maryport_http::CheckpointStart;

const USAGE: &str = "\
Usage:
  model-railway-control (--help | -h)
  model-railway-control simulate (<scenario.json> | -)
  model-railway-control replay (<report.json> | -)
  model-railway-control benchmark-scenario <2|4|8|16|32|64>
  model-railway-control benchmark-timetable (<timetable.json> | -)
  model-railway-control serve-maryport <display.html> <loopback:port> <tick-ms>
      [withrottle-loopback:port] [--new-checkpoint <file> | --checkpoint <file>]
      [--braking-profile (<profile.json> | -)]
      [--operator-station <private-ipv4:port>] [--maryport-r13]
      [--layout-effects] [--live-language] [--session-recovery]
      [--operating-session | --signalled-timetable | --r13-automatic | --r13-up-down | --r13-study-c | --r13-platform-loop |
       --engine-driver-demo |
       --driving-physics <light|heavy|low-adhesion> | --locomotive-cab <class-37|distributed-freight> |
       --signal-pilot | --point-proof-pilot | --wagon-setout |
       --false-clear-drill | --siding-restart-drill | --wagon-pickup | --brake-test-drill | --train-separation-drill |
       --separation-recovery-drill | --brake-retest-drill]
  model-railway-control serve-maryport <display.html> <loopback:port> <tick-ms> --accessory-node-drill
  model-railway-control serve-withrottle (<handover.json> | -) <loopback:port> <tick-ms>
  model-railway-control probe-dcc-ex (<monitor.json> | -)
  model-railway-control bench-dcc-ex <bench.json> --enable-control

Use - only where shown to read one JSON document from standard input until EOF.
Pass a report to replay and a timetable scenario to benchmark-timetable.
serve-withrottle needs a handover scenario with automatic events only
and a positive tick interval in milliseconds.

Maryport takes a display file and a tick of 1 to 60000 ms. The accessory drill
uses its embedded display. Put the optional WiThrottle address before flags.
--engine-driver-demo requires that address. Choose at most one mode or drill.
--maryport-r13 requires a timetable or wagon drill. With no mode specified,
it selects the signalled timetable. --signal-pilot and --point-proof-pilot
require R12.
Timetables use built-in braking. The operator station, effects, live language
and session recovery require a signalled timetable. The four --r13-* modes
allow layout effects but exclude external cabs, live language and checkpoints.
--session-recovery and --siding-restart-drill each require a checkpoint path.
Timetable checkpoints require --session-recovery.
Use --new-checkpoint for a new session at an unused path.
Use --checkpoint to recover the latest committed session at the same path.

probe-dcc-ex queries an authorised endpoint using a monitor configuration.
bench-dcc-ex requires a configuration file and --enable-control.
It rejects - for configuration because standard input carries operator intents.
Send one JSON object per line, up to 4096 bytes including the line ending.
Keep input open until {\"type\":\"quit\"}. EOF or an oversized line can discard
queued intents.
Physical operation requires separate owner approval.
";

struct JsonInput {
    source: String,
    bytes: Vec<u8>,
}

impl JsonInput {
    fn read(source: &OsStr) -> Result<Self, String> {
        let path = Path::new(source);
        let mut bytes = Vec::new();
        let source = if source == "-" {
            io::stdin()
                .lock()
                .read_to_end(&mut bytes)
                .map_err(|error| format!("cannot read standard input: {error}"))?;
            "standard input".to_owned()
        } else {
            let name = path.display().to_string();
            File::open(path)
                .map_err(|error| format!("cannot open {name}: {error}"))?
                .read_to_end(&mut bytes)
                .map_err(|error| format!("cannot read {name}: {error}"))?;
            name
        };
        Ok(Self { source, bytes })
    }

    fn parse<T: DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_slice(&self.bytes)
            .map_err(|error| format!("cannot read JSON from {}: {error}", self.source))
    }
}

// Probe only the scenario's distinguishing field. Parsing the original bytes as the full
// type preserves strict field validation and JSON error locations.
#[derive(Deserialize)]
struct ScenarioShape {
    #[serde(rename = "loop")]
    loop_track: Option<IgnoredAny>,
    passing_loop: Option<IgnoredAny>,
    shunting: Option<IgnoredAny>,
    handover: Option<IgnoredAny>,
    timetable: Option<IgnoredAny>,
    natural_language: Option<IgnoredAny>,
}

enum ScenarioKind {
    TerminalBlock,
    ContinuousLoop,
    PassingLoop,
    Shunting,
    Handover,
    Timetable,
    NaturalLanguage,
}

impl ScenarioShape {
    fn kind(&self) -> ScenarioKind {
        if self.natural_language.is_some() {
            ScenarioKind::NaturalLanguage
        } else if self.timetable.is_some() {
            ScenarioKind::Timetable
        } else if self.handover.is_some() {
            ScenarioKind::Handover
        } else if self.shunting.is_some() {
            ScenarioKind::Shunting
        } else if self.passing_loop.is_some() {
            ScenarioKind::PassingLoop
        } else if self.loop_track.is_some() {
            ScenarioKind::ContinuousLoop
        } else {
            ScenarioKind::TerminalBlock
        }
    }
}

#[derive(Deserialize)]
struct ReportShape {
    accessory_node: Option<IgnoredAny>,
    scenario: Option<ScenarioShape>,
    operating_session: Option<IgnoredAny>,
}

fn write_report(report: &impl Serialize) -> Result<(), String> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, report)
        .map_err(|error| format!("cannot write report: {error}"))?;
    writeln!(stdout).map_err(|error| format!("cannot write report: {error}"))?;
    stdout
        .flush()
        .map_err(|error| format!("cannot flush report: {error}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DccExMonitor {
    endpoint: SocketAddr,
    timeout_ms: u64,
    max_feedback_age_ms: u64,
    blocks: Vec<BlockSensor>,
    points: Vec<PointSensors>,
}

#[derive(Serialize)]
struct DccExReport {
    events: Vec<StationEvent>,
    feedback: FeedbackSnapshot,
}

fn probe_dcc_ex(monitor: DccExMonitor) -> Result<DccExReport, String> {
    const MAX_EVENTS: usize = 512;
    let timeout = Duration::from_millis(monitor.timeout_ms);
    let feedback = FeedbackConfig {
        blocks: monitor.blocks,
        points: monitor.points,
        max_age: Duration::from_millis(monitor.max_feedback_age_ms),
    };
    let mut adapter = Adapter::connect(monitor.endpoint, timeout, feedback, None)
        .map_err(|error| format!("cannot open DCC-EX monitor: {error}"))?;
    for command in [Command::QueryStatus, Command::QuerySensors] {
        adapter
            .send(command)
            .map_err(|error| format!("DCC-EX query failed: {error}"))?;
    }
    let started = Instant::now();
    let mut events = Vec::new();
    while let Some(remaining) = timeout.checked_sub(started.elapsed()) {
        if remaining.is_zero() {
            break;
        }
        events.extend(
            adapter
                .receive(remaining)
                .map_err(|error| format!("DCC-EX read failed: {error}"))?,
        );
        if events.len() > MAX_EVENTS {
            return Err("DCC-EX monitor received too many events in one sample".to_owned());
        }
    }
    Ok(DccExReport {
        events,
        feedback: adapter.feedback(),
    })
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [flag] if flag == "--help" || flag == "-h" => {
            print!("{USAGE}");
            Ok(())
        }
        [command, source] if command == "simulate" => {
            let input = JsonInput::read(source)?;
            match input.parse::<ScenarioShape>()?.kind() {
                ScenarioKind::TerminalBlock => write_report(&simulate(input.parse::<Scenario>()?)?),
                ScenarioKind::ContinuousLoop => {
                    write_report(&simulate_loop(input.parse::<LoopScenario>()?)?)
                }
                ScenarioKind::PassingLoop => write_report(&simulate_passing_loop(
                    input.parse::<PassingLoopScenario>()?,
                )?),
                ScenarioKind::Shunting => {
                    write_report(&simulate_shunting(input.parse::<ShuntingScenario>()?)?)
                }
                ScenarioKind::Handover => {
                    write_report(&simulate_handover(input.parse::<HandoverScenario>()?)?)
                }
                ScenarioKind::Timetable => {
                    write_report(&simulate_timetable(input.parse::<TimetableScenario>()?)?)
                }
                ScenarioKind::NaturalLanguage => write_report(&simulate_natural_language(
                    input.parse::<NaturalLanguageScenario>()?,
                )?),
            }
        }
        [command, source] if command == "replay" => {
            let input = JsonInput::read(source)?;
            let shape = input.parse::<ReportShape>()?;
            if shape.accessory_node.is_some() {
                use model_railway_control::accessory_node::{Report, replay_accessory};

                return write_report(&replay_accessory(&input.parse::<Report>()?)?);
            }
            if shape.operating_session.is_some() {
                return write_report(&replay_operating_session(
                    &input.parse::<OperatingSessionReport>()?,
                )?);
            }
            let scenario = shape.scenario.ok_or("expected a scenario in the report")?;
            match scenario.kind() {
                ScenarioKind::TerminalBlock => write_report(&replay(&input.parse::<Report>()?)?),
                ScenarioKind::ContinuousLoop => {
                    write_report(&replay_loop(&input.parse::<LoopReport>()?)?)
                }
                ScenarioKind::PassingLoop => {
                    write_report(&replay_passing_loop(&input.parse::<PassingLoopReport>()?)?)
                }
                ScenarioKind::Shunting => {
                    write_report(&replay_shunting(&input.parse::<ShuntingReport>()?)?)
                }
                ScenarioKind::Handover => {
                    write_report(&replay_handover(&input.parse::<HandoverReport>()?)?)
                }
                ScenarioKind::Timetable => {
                    write_report(&replay_timetable(&input.parse::<TimetableReport>()?)?)
                }
                ScenarioKind::NaturalLanguage => write_report(&replay_natural_language(
                    &input.parse::<NaturalLanguageReport>()?,
                )?),
            }
        }
        [command, train_count] if command == "benchmark-scenario" => {
            let train_count = train_count
                .to_str()
                .and_then(|count| count.parse().ok())
                .ok_or_else(|| "expected a train count of 2, 4, 8, 16, 32 or 64".to_owned())?;
            write_report(&benchmark_workload::scenario(train_count)?)
        }
        [command, source] if command == "benchmark-timetable" => {
            let scenario = JsonInput::read(source)?.parse::<TimetableScenario>()?;
            write_report(&benchmark_timetable(scenario)?)
        }
        [command, source] if command == "probe-dcc-ex" => {
            let monitor = JsonInput::read(source)?.parse::<DccExMonitor>()?;
            write_report(&probe_dcc_ex(monitor)?)
        }
        [command, source, flag] if command == "bench-dcc-ex" && flag == "--enable-control" => {
            if source == "-" {
                return Err(
                    "bench configuration must be a file; standard input carries operator intents"
                        .into(),
                );
            }
            live_cli::run(JsonInput::read(source)?.parse()?)
        }
        [command, display, address, tick_ms, options @ ..] if command == "serve-maryport" => {
            use model_railway_control::maryport_live::{
                CabKind, LiveFeatures, MaryportPilot, PhysicsPreset,
            };

            let (withrottle, flags) = match options {
                [port, flags @ ..] if !port.as_encoded_bytes().starts_with(b"--") => {
                    (Some(port), flags)
                }
                flags => (None, flags),
            };
            let mut checkpoint = None;
            let mut braking_profile = None;
            let mut pilot = None;
            let mut operator_address = None;
            let mut maryport_r13 = false;
            let mut layout_effects = false;
            let mut live_language = false;
            let mut session_recovery = false;
            let accessory_node = matches!(options, [only] if only == "--accessory-node-drill");
            let mut flags = flags.iter();
            while let Some(flag) = flags.next() {
                match flag {
                    _ if accessory_node => {}
                    flag if flag == "--maryport-r13" && !maryport_r13 => {
                        maryport_r13 = true;
                    }
                    flag if flag == "--layout-effects" && !layout_effects => {
                        layout_effects = true;
                    }
                    flag if flag == "--live-language" && !live_language => {
                        live_language = true;
                    }
                    flag if flag == "--session-recovery" && !session_recovery => {
                        session_recovery = true;
                    }
                    flag if flag == "--checkpoint" || flag == "--new-checkpoint" => {
                        if checkpoint.is_some() {
                            return Err(format!("invalid Maryport options\n{USAGE}"));
                        }
                        let file = flags
                            .next()
                            .filter(|arg| !arg.as_encoded_bytes().starts_with(b"--"))
                            .ok_or("expected a checkpoint file")?;
                        checkpoint = Some(if flag == "--new-checkpoint" {
                            CheckpointStart::New(Path::new(file))
                        } else {
                            CheckpointStart::Recover(Path::new(file))
                        });
                    }
                    flag if flag == "--braking-profile" && braking_profile.is_none() => {
                        let file = flags.next().ok_or("expected a braking profile file")?;
                        braking_profile = Some(JsonInput::read(file)?.parse()?);
                    }
                    flag if flag == "--operator-station" && operator_address.is_none() => {
                        operator_address = Some(
                            flags
                                .next()
                                .and_then(|address| address.to_str())
                                .and_then(|address| address.parse::<SocketAddr>().ok())
                                .ok_or(
                                    "--operator-station expects a private IPv4 address and port",
                                )?,
                        );
                    }
                    flag if flag == "--operating-session" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::OperatingSession);
                    }
                    flag if flag == "--signalled-timetable" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::SignalledTimetable);
                    }
                    flag if flag == "--r13-up-down" && pilot.is_none() => {
                        maryport_r13 = true;
                        pilot = Some(MaryportPilot::UpDown);
                    }
                    flag if flag == "--r13-study-c" && pilot.is_none() => {
                        maryport_r13 = true;
                        pilot = Some(MaryportPilot::StudyC);
                    }
                    flag if flag == "--r13-platform-loop" && pilot.is_none() => {
                        maryport_r13 = true;
                        pilot = Some(MaryportPilot::PlatformLoop);
                    }
                    flag if flag == "--r13-automatic" && pilot.is_none() => {
                        maryport_r13 = true;
                        pilot = Some(MaryportPilot::Automatic);
                    }
                    flag if flag == "--engine-driver-demo" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::EngineDriverDemo);
                    }
                    flag if flag == "--driving-physics" && pilot.is_none() => {
                        let preset = match flags.next().and_then(|name| name.to_str()) {
                            Some("light") => PhysicsPreset::Light,
                            Some("heavy") => PhysicsPreset::Heavy,
                            Some("low-adhesion") => PhysicsPreset::LowAdhesion,
                            _ => {
                                return Err(
                                    "--driving-physics expects light, heavy or low-adhesion"
                                        .to_owned(),
                                );
                            }
                        };
                        pilot = Some(MaryportPilot::DrivingPhysics(preset));
                    }
                    flag if flag == "--locomotive-cab" && pilot.is_none() => {
                        let kind = match flags.next().and_then(|name| name.to_str()) {
                            Some("class-37") => CabKind::Class37,
                            Some("distributed-freight") => CabKind::DistributedFreight,
                            _ => {
                                return Err(
                                    "--locomotive-cab expects class-37 or distributed-freight"
                                        .to_owned(),
                                );
                            }
                        };
                        pilot = Some(MaryportPilot::LocomotiveCab(kind));
                    }
                    flag if flag == "--signal-pilot" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::Signal);
                    }
                    flag if flag == "--point-proof-pilot" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::PointProof);
                    }
                    flag if flag == "--wagon-setout" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::WagonSetOut);
                    }
                    flag if flag == "--false-clear-drill" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::FalseClear);
                    }
                    flag if flag == "--siding-restart-drill" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::SidingRestart);
                    }
                    flag if flag == "--brake-test-drill" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::BrakeTest);
                    }
                    flag if flag == "--wagon-pickup" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::WagonPickup);
                    }
                    flag if flag == "--train-separation-drill" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::TrainSeparation);
                    }
                    flag if flag == "--separation-recovery-drill" && pilot.is_none() => {
                        pilot = Some(MaryportPilot::SeparationRecovery);
                    }
                    flag if flag == "--brake-retest-drill" && pilot.is_none() => {
                        maryport_r13 = true;
                        pilot = Some(MaryportPilot::SeparationRecovery);
                    }
                    _ => return Err(format!("invalid Maryport options\n{USAGE}")),
                }
            }
            if matches!(
                pilot,
                Some(
                    MaryportPilot::UpDown
                        | MaryportPilot::StudyC
                        | MaryportPilot::PlatformLoop
                        | MaryportPilot::Automatic
                )
            ) && (operator_address.is_some()
                || withrottle.is_some()
                || live_language
                || session_recovery
                || checkpoint.is_some()
                || braking_profile.is_some())
            {
                return Err("R13 opposing routes use the local signalled cab only".to_owned());
            }
            if operator_address.is_some() || layout_effects || live_language || session_recovery {
                match pilot {
                    None => pilot = Some(MaryportPilot::SignalledTimetable),
                    Some(
                        MaryportPilot::SignalledTimetable
                        | MaryportPilot::UpDown
                        | MaryportPilot::StudyC
                        | MaryportPilot::PlatformLoop
                        | MaryportPilot::Automatic
                        | MaryportPilot::BrakeTest
                        | MaryportPilot::EngineDriverDemo
                        | MaryportPilot::DrivingPhysics(_)
                        | MaryportPilot::LocomotiveCab(_),
                    ) => {}
                    _ if session_recovery => {
                        return Err(
                            "Session recovery requires a signalled virtual timetable.".to_owned()
                        );
                    }
                    _ if live_language => {
                        return Err(
                            "Live language requires a signalled virtual timetable.".to_owned()
                        );
                    }
                    _ if layout_effects => {
                        return Err(
                            "Layout effects require a signalled virtual timetable.".to_owned()
                        );
                    }
                    _ => {
                        return Err(
                            "The operator station requires a signalled virtual timetable."
                                .to_owned(),
                        );
                    }
                }
            }
            if maryport_r13 && pilot.is_none() {
                pilot = Some(MaryportPilot::SignalledTimetable);
            }
            if checkpoint.is_none() {
                let required = "requires --checkpoint <file> or --new-checkpoint <file>";
                if pilot == Some(MaryportPilot::SidingRestart) {
                    return Err(format!("--siding-restart-drill {required}"));
                }
                if session_recovery {
                    return Err(format!("--session-recovery {required}"));
                }
            }
            if matches!(
                pilot,
                Some(
                    MaryportPilot::OperatingSession
                        | MaryportPilot::BrakeTest
                        | MaryportPilot::SignalledTimetable
                        | MaryportPilot::EngineDriverDemo
                        | MaryportPilot::DrivingPhysics(_)
                        | MaryportPilot::LocomotiveCab(_)
                )
            ) && checkpoint.is_some()
                && !session_recovery
            {
                return Err("The operating timetable does not support checkpoints".to_owned());
            }
            if pilot == Some(MaryportPilot::EngineDriverDemo) && withrottle.is_none() {
                return Err(
                    "--engine-driver-demo requires a WiThrottle loopback address".to_owned(),
                );
            }
            let address: SocketAddr = address
                .to_str()
                .and_then(|address| address.parse().ok())
                .ok_or_else(|| "expected a loopback address such as 127.0.0.1:8766".to_owned())?;
            let tick_ms: u64 = tick_ms
                .to_str()
                .and_then(|interval| interval.parse().ok())
                .filter(|interval| (1..=60_000).contains(interval))
                .ok_or_else(|| {
                    "tick interval must be between 1 and 60000 milliseconds".to_owned()
                })?;
            let withrottle = withrottle
                .map(|address| {
                    address
                        .to_str()
                        .and_then(|address| address.parse().ok())
                        .ok_or_else(|| {
                            "expected a WiThrottle loopback address such as 127.0.0.1:12090"
                                .to_owned()
                        })
                })
                .transpose()?;
            maryport_http::serve(
                Path::new(display),
                maryport_http::ListenAddresses {
                    local: address,
                    operator: operator_address,
                },
                Duration::from_millis(tick_ms),
                withrottle,
                maryport_http::SessionOptions {
                    accessory_node,
                    maryport_r13,
                    checkpoint,
                    braking_profile,
                    pilot,
                    features: LiveFeatures {
                        layout_effects,
                        live_language,
                        session_recovery,
                    },
                },
            )
        }
        [command, source, address, tick_ms] if command == "serve-withrottle" => {
            let address: SocketAddr = address
                .to_str()
                .and_then(|address| address.parse().ok())
                .ok_or_else(|| {
                    "expected a loopback socket address such as 127.0.0.1:12090".to_owned()
                })?;
            let tick_ms: u64 = tick_ms
                .to_str()
                .and_then(|interval| interval.parse().ok())
                .filter(|interval| *interval > 0)
                .ok_or_else(|| {
                    "tick interval must be a positive number of milliseconds".to_owned()
                })?;
            let scenario = JsonInput::read(source)?.parse::<HandoverScenario>()?;
            serve_withrottle(&scenario, address, Duration::from_millis(tick_ms))
        }
        _ => Err(format!("expected a command and its arguments\n{USAGE}")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
