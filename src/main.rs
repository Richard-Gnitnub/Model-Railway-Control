use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

use model_railway_control::{
    LoopReport, LoopScenario, Report, Scenario, replay, replay_loop, simulate, simulate_loop,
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
            if input.parse::<ScenarioShape>()?.loop_track.is_some() {
                write_report(&simulate_loop(input.parse::<LoopScenario>()?)?)
            } else {
                write_report(&simulate(input.parse::<Scenario>()?)?)
            }
        }
        [command, source] if command == "replay" => {
            let input = JsonInput::read(source)?;
            if input.parse::<ReportShape>()?.scenario.loop_track.is_some() {
                write_report(&replay_loop(&input.parse::<LoopReport>()?)?)
            } else {
                write_report(&replay(&input.parse::<Report>()?)?)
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
