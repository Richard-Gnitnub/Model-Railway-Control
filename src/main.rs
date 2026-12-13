use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

use model_railway_control::shunting::{
    ShuntingReport, ShuntingScenario, replay_shunting, simulate_shunting,
};
use model_railway_control::{
    LoopReport, LoopScenario, PassingLoopReport, PassingLoopScenario, Report, Scenario, replay,
    replay_loop, replay_passing_loop, simulate, simulate_loop, simulate_passing_loop,
};
use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};

const USAGE: &str = "\
Usage:
  model-railway-control simulate <scenario.json>
  model-railway-control replay <report.json>

Use - to read JSON from standard input.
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

// Probe only the topology field. Parsing the original bytes again as the full
// type preserves strict field validation and JSON error locations.
#[derive(Deserialize)]
struct ScenarioShape {
    #[serde(rename = "loop")]
    loop_track: Option<IgnoredAny>,
    passing_loop: Option<IgnoredAny>,
    shunting: Option<IgnoredAny>,
}

enum ScenarioKind {
    TerminalBlock,
    ContinuousLoop,
    PassingLoop,
    Shunting,
}

impl ScenarioShape {
    fn kind(&self) -> ScenarioKind {
        if self.shunting.is_some() {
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
    scenario: ScenarioShape,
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
            }
        }
        [command, source] if command == "replay" => {
            let input = JsonInput::read(source)?;
            match input.parse::<ReportShape>()?.scenario.kind() {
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
            }
        }
        _ => Err(format!("expected a command and an input path\n{USAGE}")),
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
